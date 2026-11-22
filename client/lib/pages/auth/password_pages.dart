import 'package:chat_client/features/auth/auth_controller.dart';
import 'package:chat_client/shared/routing/app_routes.dart';
import 'package:flutter/material.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';

class ForgotPasswordPage extends ConsumerStatefulWidget {
  const ForgotPasswordPage({super.key});

  @override
  ConsumerState<ForgotPasswordPage> createState() => _ForgotPasswordPageState();
}

class _ForgotPasswordPageState extends ConsumerState<ForgotPasswordPage> {
  final _formKey = GlobalKey<FormState>();
  final _emailController = TextEditingController();

  @override
  void dispose() {
    _emailController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!(_formKey.currentState?.validate() ?? false)) {
      return;
    }
    await ref.read(authControllerProvider.notifier).forgotPassword(_emailController.text);
  }

  @override
  Widget build(BuildContext context) {
    final isLoading = ref.watch(authControllerProvider.select((s) => s.isLoading));
    final infoMessage = ref.watch(authControllerProvider.select((s) => s.infoMessage));
    final errorMessage = ref.watch(authControllerProvider.select((s) => s.errorMessage));

    return _PasswordFormScaffold(
      title: 'Quên mật khẩu',
      formKey: _formKey,
      infoMessage: infoMessage,
      errorMessage: errorMessage,
      children: <Widget>[
        TextFormField(
          controller: _emailController,
          keyboardType: TextInputType.emailAddress,
          decoration: const InputDecoration(
            labelText: 'Email đã đăng ký',
            border: OutlineInputBorder(),
          ),
          validator: (value) {
            if (value == null || !value.contains('@')) {
              return 'Vui lòng nhập email hợp lệ.';
            }
            return null;
          },
        ),
        const SizedBox(height: 16),
        FilledButton(
          onPressed: isLoading ? null : _submit,
          child: const Text('Gửi yêu cầu đặt lại'),
        ),
        const SizedBox(height: 8),
        TextButton(
          onPressed: () => context.push(AppRoutes.resetPassword),
          child: const Text('Đã có mã đặt lại? Nhập mã ngay'),
        ),
      ],
    );
  }
}

class ResetPasswordPage extends ConsumerStatefulWidget {
  const ResetPasswordPage({super.key});

  @override
  ConsumerState<ResetPasswordPage> createState() => _ResetPasswordPageState();
}

class _ResetPasswordPageState extends ConsumerState<ResetPasswordPage> {
  final _formKey = GlobalKey<FormState>();
  final _tokenController = TextEditingController();
  final _newPasswordController = TextEditingController();

  @override
  void dispose() {
    _tokenController.dispose();
    _newPasswordController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!(_formKey.currentState?.validate() ?? false)) {
      return;
    }
    final ok = await ref.read(authControllerProvider.notifier).resetPassword(
          resetToken: _tokenController.text,
          newPassword: _newPasswordController.text,
        );
    if (!mounted || !ok) return;
    context.go(AppRoutes.login);
  }

  @override
  Widget build(BuildContext context) {
    final isLoading = ref.watch(authControllerProvider.select((s) => s.isLoading));
    final errorMessage = ref.watch(authControllerProvider.select((s) => s.errorMessage));

    return _PasswordFormScaffold(
      title: 'Đặt lại mật khẩu',
      formKey: _formKey,
      errorMessage: errorMessage,
      children: <Widget>[
        TextFormField(
          controller: _tokenController,
          decoration: const InputDecoration(
            labelText: 'Mã đặt lại (Email hoặc Admin CLI)',
            border: OutlineInputBorder(),
          ),
          validator: (value) {
            if (value == null || value.trim().isEmpty) {
              return 'Vui lòng nhập mã đặt lại.';
            }
            return null;
          },
        ),
        const SizedBox(height: 12),
        TextFormField(
          controller: _newPasswordController,
          obscureText: true,
          decoration: const InputDecoration(
            labelText: 'Mật khẩu mới (tối thiểu 10 ký tự)',
            border: OutlineInputBorder(),
          ),
          validator: (value) {
            if (value == null || value.length < 10) {
              return 'Mật khẩu phải từ 10 ký tự trở lên.';
            }
            return null;
          },
        ),
        const SizedBox(height: 16),
        FilledButton(
          onPressed: isLoading ? null : _submit,
          child: const Text('Xác nhận đặt lại mật khẩu'),
        ),
      ],
    );
  }
}

class ChangePasswordPage extends ConsumerStatefulWidget {
  const ChangePasswordPage({super.key});

  @override
  ConsumerState<ChangePasswordPage> createState() => _ChangePasswordPageState();
}

class _ChangePasswordPageState extends ConsumerState<ChangePasswordPage> {
  final _formKey = GlobalKey<FormState>();
  final _currentPasswordController = TextEditingController();
  final _newPasswordController = TextEditingController();

  @override
  void dispose() {
    _currentPasswordController.dispose();
    _newPasswordController.dispose();
    super.dispose();
  }

  Future<void> _submit() async {
    if (!(_formKey.currentState?.validate() ?? false)) {
      return;
    }
    final ok = await ref.read(authControllerProvider.notifier).changePassword(
          currentPassword: _currentPasswordController.text,
          newPassword: _newPasswordController.text,
        );
    if (!mounted || !ok) return;
    _currentPasswordController.clear();
    _newPasswordController.clear();
  }

  @override
  Widget build(BuildContext context) {
    final isLoading = ref.watch(authControllerProvider.select((s) => s.isLoading));
    final infoMessage = ref.watch(authControllerProvider.select((s) => s.infoMessage));
    final errorMessage = ref.watch(authControllerProvider.select((s) => s.errorMessage));

    return _PasswordFormScaffold(
      title: 'Đổi mật khẩu',
      formKey: _formKey,
      infoMessage: infoMessage,
      errorMessage: errorMessage,
      children: <Widget>[
        TextFormField(
          controller: _currentPasswordController,
          obscureText: true,
          decoration: const InputDecoration(
            labelText: 'Mật khẩu hiện tại',
            border: OutlineInputBorder(),
          ),
          validator: (value) {
            if (value == null || value.isEmpty) {
              return 'Vui lòng nhập mật khẩu hiện tại.';
            }
            return null;
          },
        ),
        const SizedBox(height: 12),
        TextFormField(
          controller: _newPasswordController,
          obscureText: true,
          decoration: const InputDecoration(
            labelText: 'Mật khẩu mới (tối thiểu 10 ký tự)',
            border: OutlineInputBorder(),
          ),
          validator: (value) {
            if (value == null || value.length < 10) {
              return 'Mật khẩu mới phải từ 10 ký tự trở lên.';
            }
            return null;
          },
        ),
        const SizedBox(height: 16),
        FilledButton(
          onPressed: isLoading ? null : _submit,
          child: const Text('Cập nhật mật khẩu'),
        ),
      ],
    );
  }
}

class _PasswordFormScaffold extends StatelessWidget {
  const _PasswordFormScaffold({
    required this.title,
    required this.formKey,
    required this.children,
    this.infoMessage,
    this.errorMessage,
  });

  final String title;
  final GlobalKey<FormState> formKey;
  final List<Widget> children;
  final String? infoMessage;
  final String? errorMessage;

  @override
  Widget build(BuildContext context) {
    final info = infoMessage;
    final error = errorMessage;
    return Scaffold(
      appBar: AppBar(title: Text(title)),
      body: Center(
        child: ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 420),
          child: Padding(
            padding: const EdgeInsets.all(24),
            child: Form(
              key: formKey,
              child: Column(
                mainAxisSize: MainAxisSize.min,
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: <Widget>[
                  if (info != null) ...<Widget>[
                    Text(
                      info,
                      style: TextStyle(color: Theme.of(context).colorScheme.primary),
                    ),
                    const SizedBox(height: 12),
                  ],
                  if (error != null) ...<Widget>[
                    Text(
                      error,
                      style: TextStyle(color: Theme.of(context).colorScheme.error),
                    ),
                    const SizedBox(height: 12),
                  ],
                  ...children,
                ],
              ),
            ),
          ),
        ),
      ),
    );
  }
}
